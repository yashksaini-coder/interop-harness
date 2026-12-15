# idesk: plan, run and judge libp2p interop tests

`idesk` is a small Rust tool that sits on top of
[libp2p/unified-testing](https://github.com/libp2p/unified-testing). It reuses
unified-testing's `images.yaml`, its Docker images and its test contract (env vars
plus Redis) unchanged, and replaces three things around them:

- **Planner**: decides which dialer x listener tests to run, and which images to build,
  from what actually changed.
- **Runner**: runs each test as two plain `docker run` containers on one shared network
  and Redis (no `docker compose` per test).
- **Judge**: gives each test a verdict with the phase that failed, instead of pass/fail.
- **Builder** (milestone 2): builds only images whose content changed, and keeps every
  image in a registry under its content fingerprint, so any machine pulls instead of
  rebuilding.

It is a prototype (milestones 1 to 3 built and measured; milestone 4, the AWS setup, written but not applied). Nothing here has been pushed or proposed upstream.

## Status

- **M1 planner, runner, judge:** done, measured in a sandbox (Dec 15, 2026).
- **M2 builder + registry:** done, measured in the sandbox.
- **M3 legacy images (redis-proxy):** done, measured in the sandbox.
- **M4 AWS (Terraform in `aws/`):** planned, not applied; `terraform plan` not run.
- **Browser images:** not measured (Playwright downloads unreachable from the sandbox).

Design doc and build plan: [idesk design doc](https://claude.ai/artifact/GY3BkkUAjMEHMHSmYSc9q6).

## Build

```sh
cargo build --release          # tested with Rust 1.97
./target/release/idesk --help
```

One static binary (about 2 MB). Runtime needs: `git` and `docker`. No yq, no bash version
requirements.

## Quick start (inside a unified-testing checkout)

```sh
cd unified-testing

# What is in the matrix?
idesk list

# Turn the substring-based `failing` alias into exact rules you can edit
idesk import-expectations --out expectations.yaml

# PR lane: only pairs that touch a changed image, against a few anchor peers
idesk plan --lane pr --base origin/master --expectations expectations.yaml --out plan.json

# Get the plan's images: reuse local, pull from the registry, build only what is missing
idesk build --plan plan.json --registry localhost:5000

# Run it (4 workers, 1 retry) and write results.json + summary.md
idesk run --plan plan.json --workers 4 --out runs/latest --store results-store.jsonl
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

## Replay: how much would idesk have saved in the past?

```sh
idesk replay --since 2026-01-01 --out replay.csv
```

For every first-parent commit that touched `transport/images.yaml` or `transport/images/`,
it compares unified-testing's PR selection (substring match, rebuild every image in
the selected tests) with idesk's `pr` lane.

## Measured in the sandbox (Dec 15, 2026)

Host: 4 vCPU, 15.7 GiB, Docker 29. Same 6 implementations both ways (go-v0.50,
go-v0.51, go-v0.52, rust-v0.56, js-v2.x, js-v3.x = 189 tests), 4 workers, images
already built. Raw files are in `measurements/`.

| Run | Tests | Wall time | CPU core-seconds | Peak memory |
| --- | ---: | ---: | ---: | ---: |
| unified-testing, all 189 | 189 | 367 s | 1225 | 4.2 GB |
| idesk full lane | 189 | 218 s | 722 | 4.6 GB |
| unified-testing, PR for js-v3.x | 42 | 172 s | 554 | 4.2 GB |
| idesk change lane, js-v3.x | 42 | 120 s | 410 | 4.7 GB |
| idesk pr lane, js-v3.x | 20 | 58 s | 196 | 4.3 GB |
| idesk full lane again with `--store` | 0 | under 1 s | - | - |

Replay over the 58 commits since Jan 1, 2026 that touched transport images: unified's
PR selection added up to 7,969 tests and 518 image rebuilds; idesk's `pr` lane to 6,452
tests and 131 image builds. Per commit (median): 45 to 30 tests, 7 to 1 image.

Judge check: with a fault-injection wrapper around go-v0.52 (`sandbox/fault.sh`), the
judge reported `listen` timeouts, `dial+handshake` failures, an `unsupported` exit 127,
a `known-fail` from a rule, and `flaky` for a random failure that passed on retry
(`measurements/idesk-fault*`).

## Building images (milestone 2)

`idesk build --plan plan.json --registry <host:port>` (or `--ids a,b,c`) gets each image
the plan needs, in this order:

1. **local**: `idesk-cache/<id>:<fingerprint>` is already on this machine;
2. **registry**: pull `<registry>/idesk/<id>:<fingerprint>`;
3. **build**: run unified-testing's own `lib/build-single-image.sh` for that one image,
   then tag it and push it to the registry.

Each image is also tagged with the name unified-testing expects
(`transport-implementations-<id>`), so `idesk run` and unified's `run.sh` both find it.
The fingerprint covers the `images.yaml` entry and the image's build inputs; browser
images fold in their base image's fingerprint, and bases are built first. `--dry-run`
lists what would be built; `--no-push` builds without pushing. A report goes to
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
| Build all 6 from nothing (idesk, includes push) | 6 | 471 s | 6.2 GB images + 11.2 GB build cache |
| Same, unified-testing forced rebuild | 6 | 452 s | 6.2 GB images + 11.2 GB build cache |
| Fresh machine, nothing changed (idesk) | 0, 6 pulled | 28 s | 6.2 GB images, no build cache |
| Fresh machine, js-v3.x changed (idesk) | 1, 5 pulled | 63 s | 6.2 GB images + 1.8 GB build cache |
| Warm machine, js-v3.x changed (idesk) | 1, 5 reused | 48 s | as before |
| Warm machine, js-v3.x changed (unified forced rebuild) | 6, cache hits | 49 s | 6.2 GB images + 12.0 GB build cache |
| `images.yaml` comment-only change (idesk) | 0 | plan: 0 tests | - |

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
`listenerAddr`. `idesk run` handles them the way unified's `run.sh` does: when either
side is legacy it starts one small `libp2p-redis-proxy` container for that test, which
renames the key to the test's own key, and points the legacy side at it. Nothing in
the images changes.

`idesk build` builds the proxy image too when a plan has a legacy image. Its fingerprint
is the content of `lib/redis-proxy`, so it is pulled from the registry like any other
image (1.3 MB).

Upstream's `failing` alias lists every legacy image, so today neither unified's PR and
daily runs nor idesk's default expectations run them. To run them anyway, pass an empty
expectations file (`rules: []`, see `measurements/m3/no-expect.yaml`).

### Measured in the sandbox (Dec 15, 2026)

4 vCPU, 4 workers, all images already local. Files in `measurements/m3/`.

| What | unified `run.sh` | idesk |
| --- | --- | --- |
| go-v0.45 against go-v0.50..v0.52, rust-v0.56, js-v2.x, js-v3.x (85 tests) | 82 pass, 3 fail, 321 s, 409 CPU core-s | same 82 pass, 3 fail, 70 s, 150 core-s |
| rust-v0.55 against the same peers (82 tests) | 82 pass, 324 s, 414 core-s | 82 pass, 60 s, 172 core-s |
| go-v0.45 and rust-v0.55 against each other (31 tests) | not run | 31 pass, 13 s |

The 3 failures are the same in both runners: go-v0.50, v0.51 and v0.52 dialers cannot
connect to a go-v0.45 WebTransport listener (the other direction passes). Builds:
go-v0.45 34 s, rust-v0.55 285 s, proxy 33 s. idesk's peak memory was higher
(2.8 GB against 1.7 to 2.0 GB) because it keeps more containers running at once.

## Browser images

Not measured. All three js-v3.x browser builds (chromium, firefox, webkit) stopped at
`playwright-core install --with-deps`: Ubuntu packages installed, but the Playwright
browser download servers (`cdn.playwright.dev` and its Microsoft mirror) do not resolve
from this sandbox. Error lines are in `measurements/m3/build-logs/`. idesk builds and
runs browser images with the same Dockerfiles and the same `docker run` path as other
images, so they should work on a machine with normal internet, but that is not checked.
`chromium-rust-*` images were not tried; they are in the `failing` alias too.

## AWS (milestone 4: planned, not applied)

`aws/` holds a Terraform setup and a runner script for running idesk on AWS with nothing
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

- Browser images (chromium/firefox/webkit) could not be built or run in the sandbox
  (Playwright's download servers are not reachable from it).
- Legacy images other than go-v0.45 and rust-v0.55 were not tried.
- `idesk build` has not been run against ECR, or with browser or `github`-snapshot
  images that need submodules.
- The AWS setup in `aws/` has not been applied or run (needs Yash's go-ahead and his
  account); `terraform plan` has not been run on it.

## Sandbox-only files

`sandbox/` holds helpers that are **not** part of the tool: a Docker build shim that adds
this sandbox's proxy certificate, the resource sampler used for the numbers above, and
the fault-injection image. Images that install Debian packages (for example python-v0.x)
could not be built in this sandbox because the Debian archive is not reachable from it.
