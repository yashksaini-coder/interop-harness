# Command line

Back to the [README](../README.md).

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

## Output for CI: `--json`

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
don't fail the run). An error that stops the run itself (a bad flag value, plan file or preset,
no Docker) exits 2, and with `--json` it is sent as a `failed` event. `peermatrix images --json` prints the `image_started`, `image_ready` and `images_done` events.

## Reports: what a run leaves behind

Every run writes these files into its output folder (`--out`, default `runs/latest`):

| File | For | Why this format |
|---|---|---|
| `report.html` | reading the run | One page with its styles inline: opens offline in any browser, and can be attached to an issue or kept as a CI artifact |
| `results.json` | scripts | Every test and every attempt, with phases, timings and log paths (`peermatrix/results/v1`) |
| `measurements.json` | comparing runs | Timings (min, p50, p90, max, mean), tests per minute, the slowest tests, time per family pair, CPU and memory samples, image build times (`peermatrix/measurements/v1`) |
| `results.yaml` | unified-testing's own tools | Same layout as `run.sh` writes |
| `summary.md` | CI job summaries, PR comments | Failures first, grouped by phase |

The report puts what needs a look first (each failed, timed out or flaky test, with the tail
of both containers' logs), then the dialer x listener grid, timings, CPU and memory during
the run, the images, and every test with a filter box.

`runs/latest` is reused by the next run, so the five files (not the container logs) are also
copied to `runs/archive/<run id>/`, where the run id is the start time in UTC, such as
`20261218-171503`. The newest 30 copies are kept.

```sh
peermatrix run --ids go-v0.52,rust-v0.56 -y --archive ci-runs --keep-runs 100
peermatrix report --open                 # open runs/latest/report.html in the browser
peermatrix report runs/archive/20261218-171503 --open
peermatrix report --list                 # the kept runs, newest first
jq '.tests.duration_ms' runs/latest/measurements.json
```

| Flag | Default | What it does |
|---|---|---|
| `--archive DIR` | `archive` next to `--out` | where each run's copy goes |
| `--keep-runs N` | 30 | copies to keep; `0` keeps all. Only folders named like a run id are ever removed, never the copy just made or the output folder |

`peermatrix report DIR` writes `report.html` (and `measurements.json`, without machine load or
image times) for a run folder from before reports existed; an existing page is left as it is.
`--rebuild` writes it again from `results.json`, reading the log tails from the log files now
in the output folder, which a newer run may have replaced. In the TUI, `o` on Home or Live run opens
the last run's report.

## History from the command line

`peermatrix history` prints the same statuses as screen 7, from the result store:

```sh
peermatrix history              # tests that need a look: flaky, broke, failing
peermatrix history --flaky      # only flaky tests, highest flake rate first
peermatrix history --all        # every test in the store
peermatrix history --store results.jsonl --json   # schema peermatrix/history/v1
```

```
7 runs in m6store.jsonl
flaky      2/3      ++x+x+x  7 runs  faulty-go x faulty-go (quic-v1)  failed and passed on the same images
flaky      1/3      ~++~+~+  7 runs  faulty-go x go-v0.52 (quic-v1)  passed only on a retry
broke               ++++xxx  7 runs  faulty-go x go-v0.52 (tcp, noise, yamux)  pass -> fail when the faulty-go image changed (dialer)
failing             xxxxxxx  7 runs  go-v0.52 x faulty-go (tcp, tls, yamux)
```

The trail runs oldest to newest (`+` pass, `~` passed on a retry, `x` fail, timeout or infra,
`-` neither). A test is flaky when, on the images of its newest run, it both passed and failed
or passed only on a retry; `2/3` means 2 of the 3 runs on those images failed or needed a retry.
A test broke (or was fixed) when its newest flip between failing and passing came with the
fingerprints shown; `same images` means the flip happened with no image change. The JSON lists
each test with `status`, `flake_rate` (`[bad, counted]`), `flip` (with old and new dialer and
listener fingerprints) and `verdicts` newest first, so CI can fail on new flakes with `jq`.

## Lanes and plans (milestones 1-3)

The planner from milestone 1 still works with the runner:

```sh
peermatrix import-expectations --out expectations.yaml
peermatrix plan --lane pr --base origin/master --expectations expectations.yaml --out plan.json
peermatrix images --plan plan.json --registry localhost:5000
peermatrix run --plan plan.json --out runs/latest --store results-store.jsonl
```

### Lanes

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
