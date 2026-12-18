# Measurements

Back to the [README](../README.md). Raw files are under `measurements/`.

## Fitting a small machine (2 vCPU / 8 GB)

- **Workers:** `--workers 0` (default) uses one worker per CPU, capped at
  (memory - 1 GB) / 700 MB, reading the machine's or container's cgroup limits. A
  2 vCPU / 8 GB machine gets 2 workers.
- **Disk:** before fetching images peermatrix prunes unused images and build cache if free
  disk is under `--min-free-gb` (default 8); `--prune-after` cleans up after a run.
  Pulling avoids the 50-70 GB a full local build of every image needs.
- **Per test:** two containers and no compose project, network or Redis per test.

## Measured at 2 vCPU / 8 GB (Dec 15, 2026)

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

Not covered at 2 vCPU / 8 GB: browser images, legacy images, Python and other images whose
build needs the Debian archive (unreachable from the sandbox), and a pull from a remote
registry such as GHCR.

## Lanes and replay, 4 vCPU (Dec 15, 2026)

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
(`measurements/pm-fault*`).

Raw outputs recorded before the rename on Dec 16 (`results.json` schema strings and log
paths, `remake/tui-screens/`, `remake/parity.txt`, `m2/e1/disk.txt`) still show the
tool's first name. They are kept as recorded; the file names and scripts use peermatrix.
