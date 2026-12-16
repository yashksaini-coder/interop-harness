# Milestone 4 check: matrix and live run screens (Dec 16, 2026, sandbox)

Done-when from the plan: 189 tests at 2 vCPU / 8 GB no slower than the 392 s measured on
Dec 15.

## Medium-size run

Same setup as `measurements/remake/`: Docker started inside a cgroup capped to 2 vCPU and
8 GB (`start-dockerd-medium.sh`), peermatrix moved into the same cgroup (`inmedium.sh`),
`measure.sh` recording wall time, the cgroup's CPU time and peak memory. Same 189 tests
(go-v0.50, go-v0.51, go-v0.52, rust-v0.56, js-v2.x, js-v3.x, known-failing skipped), 2
workers, all 6 images already on the machine (4 pulled first from the local registry in 62 s,
not counted).

| Run | Wall time | CPU time | Peak memory | Result |
|---|---|---|---|---|
| Dec 15, before milestone 1 (`idesk`) | 392 s | 763 s | 3.5 GB | 189/189 |
| Dec 16, milestone 4 (`peermatrix run`) | 332 s | 605 s | 8 GB* | 189/189 |

\* The cgroup's figure includes page cache: 5.8 GB of it was cache, 70 MB process memory.
No OOM kills. The run also saved 189 lines to the result store (`store.jsonl`).

The difference to Dec 15 is partly run-to-run noise on a shared sandbox; the point of the
check is that the event stream, resource sampler and store writes added in milestones 2-4
did not slow it down. `summary.txt` has `measure.sh`'s line, `run-189-summary.md` the run's
own summary.

## The screens in a real terminal

`pty/` holds 140x36 screens from `peermatrix tui` driven by
`measurements/remake/tui-drive.py`, Docker still capped to 2 vCPU / 8 GB, the store from the
189-test run above:

- `a-02-impls-ready-here`: `h` on screen 2 picks the 6 images on the machine.
- `a-03-matrix-tcp`, `a-04-matrix-transport2`, `a-06-matrix-cell`: the 6 x 6 grid on tcp, all
  36 cells passing, the cell pane with each test's verdict, time and history.
- `a-08..10`: `r` on the go-v0.50 row ran its 10 tcp tests: 10 pass in 12 s.
- `a-11-matrix-after`: back on the matrix, the go-v0.50 cells now show two runs (`✓✓`).
- `b-04-matrix-js-column`, `b-05-run-mid`: `c` on the js-v2.x column (9 tests). Mid-run:
  both workers busy with the test name and elapsed time, 5 queued, "about 27 s left" at
  9 s; the run took 44 s in all, 9/9 pass.

The CPU and memory gauges read the whole machine (`/proc/stat`, `/proc/meminfo`). In the
sandbox that is the 4-CPU, 16 GB host rather than the 2 vCPU / 8 GB cgroup, so the screens
show "of 15.7 GB"; on a real medium instance the machine is the instance.

## Not covered

- No failing test in the real-terminal runs (all 189 pass); failure cells, the failed-phase
  line and `f` (rerun failed) were checked with fixture data in the snapshot tests only.
- Browser and legacy images, as in earlier milestones.
