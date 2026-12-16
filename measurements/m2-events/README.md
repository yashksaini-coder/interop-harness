# Milestone 2: event stream and --json (Dec 16, 2026)

Sandbox: 4 CPUs, 16 GB, no cgroup cap, all 6 images already local.

| Check | Result |
|---|---|
| 10 tests (go-v0.52, rust-v0.56, tcp), `--json` | 28 lines, all valid JSON, nothing on stderr, exit 0 (`smoke-10.ndjson`) |
| 1 test forced to time out (`--timeout 1 --retries 0`) | verdict timeout, phase listen, `exit_code` 1, process exit 1 (`timeout-1.ndjson`) |
| 189-test set, milestone 1 binary (text) | 189/189 pass, 245.6 s |
| 189-test set, milestone 2 binary (`--json`) | 189/189 pass, 248.5 s, 122 load samples, peak CPU 100%, peak memory 3.7 GB |
| TUI in a real terminal (pty, 140x36): local images, quic-v1 only | 16/16 pass in 6 s; progress bar shows CPU and memory from `resources` events (`tui-screens/`) |
| Unit tests | 7 pass, including the TUI run screen driven only by core events |

The two 189-test timings are within normal run-to-run variation. Both are faster than the
392 s measured on Dec 15 because that run was capped at 2 vCPU / 8 GB and these were not.
