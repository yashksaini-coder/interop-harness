# Remake measurements (Dec 15, 2026)

Sandbox: Docker daemon started inside a cgroup capped to 2 vCPU and 8 GB
(`start-dockerd-medium.sh`, containers placed under it with `--cgroup-parent`), the
runners themselves moved into the same cgroup (`inmedium.sh`). `measure.sh` records wall
time, the cgroup's CPU time and peak memory, and the size of /var/lib/docker.

- `medium-runs.txt`: one line per run (build6, ut-warm, id-warm, id-fresh).
- `ut-run.sh`, `id-run.sh`: the exact commands (same 189 tests, 2 workers).
- `*.results.yaml`: results of each run (all 189 pass).
- `build6.out`: native build of the 6 images at medium size, pushed to a local registry.
- `id-fresh.out`: run on a machine with no implementation images, pulling from the registry.
- `parity.txt`, `parity.sh`: test-list comparison with unified-testing on 12 flag sets.
- `tui-drive.py`, `tui-screens/`: the TUI driven in a pseudo-terminal (140x36): pick,
  narrow to 36 tests, run, open the dialer and listener logs.
