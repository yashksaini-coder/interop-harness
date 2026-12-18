# Known gaps

Back to the [README](../README.md).

- The command palette (`:` on every screen in the design) is not built; `?` and the footer
  list the keys instead.
- Presets save a pick, not a run's settings (workers, timeout, registry, image mode).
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
- Result-store lines from before milestone 4 have no run id, so `peermatrix history` and
  screen 7 group them into runs by time (a result within 10 minutes of the one before joins its
  run). Two runs that close together count as one.
- `!pat` in `--test-select` and `--test-ignore` works as in unified-testing: it expands to
  every implementation id without `pat`, and keeps a test if any of those is in its name, so
  `--test-select '!go'` still keeps `rust x go` tests (`measurements/review-leftovers/`).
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
